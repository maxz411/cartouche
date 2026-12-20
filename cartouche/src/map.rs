use crate::camera::Camera;
use crate::geo::{self, TILE, TileId};
use crate::labels::{LabelSet, Labeler, TileLabel};
use crate::layer::{Own, Shape};
use crate::render::{Body, GpuTile, Renderer, TileUniform};
use crate::source::{Loader, Scene, Source, Wake, wake_later};
use crate::style::{Color, Style};
use crate::text::{Glyphs, Shaped};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use web_time::{Duration, Instant};

/// How a map starts out.
pub struct Options {
    pub source: Source,
    pub style: Arc<dyn Style>,
    /// Longitude and latitude of the middle of the view, in degrees.
    pub center: [f64; 2],
    pub zoom: f64,
    /// Whether the world is a globe when zoomed out, rather than a flat map.
    pub globe: bool,
    /// The font labels are set in, as the bytes of a TrueType or OpenType file. Inter without one.
    pub font: Option<Vec<u8>>,
    /// Called from any thread when there is something new to draw.
    pub wake: Wake,
}

struct Entry {
    gpu: GpuTile,
    labels: Vec<TileLabel>,
    /// The last frame the tile was drawn in.
    used: u64,
    /// Whether the source's part is missing, its fetch having failed.
    partial: bool,
}

/// A tile drawn this frame, and the part of it that shows.
struct Shown {
    position: TileId,
    clip: [f32; 4],
}

/// A map: give it a place to draw, tell it what the pointer does, and call `update` then `render`
/// whenever a frame is wanted.
pub struct Map {
    camera: Camera,
    renderer: Renderer,
    loader: Loader,
    style: Arc<dyn Style>,
    layers: Vec<(String, Arc<Vec<Own>>)>,
    generation: u64,
    max_zoom: u8,
    /// Loaded tiles, each with the generation of style and layers it was drawn with.
    tiles: HashMap<TileId, (u64, Entry)>,
    /// Tiles the source failed to give: when to ask again, and how many times it has failed.
    failed: HashMap<TileId, (Instant, u32)>,
    wake: Wake,
    /// When the host is next woken to ask for failed tiles again.
    retry: Option<Instant>,
    shown: Vec<Shown>,
    glyphs: Glyphs,
    labeler: Labeler,
    attribution: Shaped,
    terrain_attribution: Option<Shaped>,
    frame: u64,
    last: Instant,
    globe: bool,
    /// The zoom being eased towards, and the screen point that stays put meanwhile.
    zoom_target: Option<(f64, [f64; 2])>,
    /// Recent drags, for the speed the map is let go at.
    drags: VecDeque<(Instant, [f64; 2])>,
    /// Screen pixels a second the map still glides at.
    glide: [f64; 2],
}

const FULL: [f32; 4] = [0.0, 0.0, TILE, TILE];

fn mix(a: Color, b: Color, t: f64) -> Color {
    let channel =
        |i: usize| (f64::from(a.0[i]) + (f64::from(b.0[i]) - f64::from(a.0[i])) * t).round() as u8;
    Color([channel(0), channel(1), channel(2), channel(3)])
}

impl Map {
    /// A map drawn with `device` into targets of `format`.
    pub fn new(
        device: wgpu::Device,
        queue: wgpu::Queue,
        format: wgpu::TextureFormat,
        options: Options,
    ) -> Result<Map, &'static str> {
        let font = options.font.as_deref();
        let glyphs = Glyphs::new(font.unwrap_or(include_bytes!("../assets/Inter-Medium.otf")))?;
        let mut camera = Camera {
            center: geo::mercator(options.center[0], options.center[1]),
            zoom: options.zoom,
            bearing: 0.0,
            pitch: 0.0,
            size: [1.0, 1.0],
            globe: if options.globe { 1.0 } else { 0.0 },
        };
        camera.constrain();
        let scene = Arc::new(Scene {
            style: options.style.clone(),
            layers: Vec::new(),
        });
        Ok(Map {
            camera,
            renderer: Renderer::new(device, queue, format),
            terrain_attribution: (!options.source.attribution.is_empty()).then(|| {
                glyphs.shape(
                    &format!("{} · Mapzen Terrain", options.source.attribution),
                    0.0,
                    0.0,
                )
            }),
            attribution: glyphs.shape(&options.source.attribution, 0.0, 0.0),
            max_zoom: options.source.max_zoom,
            loader: Loader::new(options.source, scene, options.wake.clone()),
            wake: options.wake,
            retry: None,
            style: options.style,
            layers: Vec::new(),
            generation: 0,
            tiles: HashMap::new(),
            failed: HashMap::new(),
            shown: Vec::new(),
            glyphs,
            labeler: Labeler::default(),
            frame: 0,
            last: Instant::now(),
            globe: options.globe,
            zoom_target: None,
            drags: VecDeque::new(),
            glide: [0.0; 2],
        })
    }

    /// Sets the size of the target in physical pixels and how many of them make a logical pixel.
    /// Everything else here is in logical pixels.
    pub fn resize(&mut self, width: u32, height: u32, density: f64) {
        let (width, height) = (width.max(1), height.max(1));
        self.renderer.resize([width, height], density as f32);
        self.camera.size = [f64::from(width) / density, f64::from(height) / density];
        self.camera.constrain();
    }

    pub fn camera(&self) -> &Camera {
        &self.camera
    }

    /// Moves the camera at once. Its size and whether it shows a globe stay as they are.
    pub fn set_camera(&mut self, camera: Camera) {
        self.camera = Camera {
            size: self.camera.size,
            globe: self.camera.globe,
            ..camera
        };
        self.camera.constrain();
        self.zoom_target = None;
        self.glide = [0.0; 2];
    }

    /// Shows the world as a globe when zoomed out, or as a flat map. The one turns into the other
    /// over a moment.
    pub fn set_globe(&mut self, globe: bool) {
        self.globe = globe;
    }

    /// Draws the map again with another style.
    pub fn set_style(&mut self, style: Arc<dyn Style>) {
        self.style = style;
        self.redraw();
    }

    /// Puts shapes of your own on the map as the layer `name`, replacing any it had. The style
    /// draws them as it draws the map's own features: it is handed each with this layer name.
    pub fn set_layer(&mut self, name: &str, shapes: Vec<Shape>) {
        self.layers.retain(|(layer, _)| layer != name);
        if !shapes.is_empty() {
            let shapes = shapes.into_iter().map(Own::new).collect();
            self.layers.push((name.to_owned(), Arc::new(shapes)));
        }
        self.redraw();
    }

    /// Has every tile drawn again. The old ones stay up until their replacements arrive.
    fn redraw(&mut self) {
        self.generation += 1;
        let scene = Scene {
            style: self.style.clone(),
            layers: self.layers.clone(),
        };
        self.loader.set_scene(Arc::new(scene), self.generation);
        self.failed.clear();
    }

    /// The screen point a longitude and latitude shows at, or `None` when it is out of sight
    /// behind the camera or round the back of the globe. Pin anything of the host's to the map
    /// with this.
    pub fn project(&self, longitude: f64, latitude: f64) -> Option<[f64; 2]> {
        let point = geo::mercator(longitude, latitude);
        // Of the copies of the world, the one nearest the middle of the view.
        let turns = (self.camera.center[0] - point[0]).round();
        self.camera.project([point[0] + turns, point[1]])
    }

    /// The longitude and latitude under a screen point.
    pub fn unproject(&self, screen: [f64; 2]) -> [f64; 2] {
        let point = self.camera.unproject(screen);
        geo::lon_lat([point[0].rem_euclid(1.0), point[1].clamp(0.0, 1.0)])
    }

    /// Drags the ground under the pointer from one screen point to another.
    pub fn pan(&mut self, from: [f64; 2], to: [f64; 2]) {
        self.camera.drag(from, to);
        self.glide = [0.0; 2];
        let now = Instant::now();
        self.drags
            .push_back((now, [to[0] - from[0], to[1] - from[1]]));
        while self
            .drags
            .front()
            .is_some_and(|(at, _)| now - *at > Duration::from_millis(100))
        {
            self.drags.pop_front();
        }
    }

    /// Lets go of a drag: the map glides on at the speed it was moving.
    pub fn release(&mut self) {
        let now = Instant::now();
        let recent = self
            .drags
            .iter()
            .filter(|(at, _)| now - *at < Duration::from_millis(100));
        let moved = recent.fold([0.0, 0.0], |sum, (_, d)| [sum[0] + d[0], sum[1] + d[1]]);
        self.glide = [moved[0] / 0.1, moved[1] / 0.1];
        if moved[0].hypot(moved[1]) < 4.0 {
            self.glide = [0.0; 2];
        }
        self.drags.clear();
    }

    /// Zooms by `levels` towards the screen point `at`, easing there over a few frames.
    pub fn zoom(&mut self, levels: f64, at: [f64; 2]) {
        let from = self.zoom_target.map_or(self.camera.zoom, |(zoom, _)| zoom);
        let to = (from + levels).clamp(self.camera.min_zoom(), crate::camera::MAX_ZOOM);
        self.zoom_target = Some((to, at));
        self.glide = [0.0; 2];
    }

    /// Zooms by `levels` about the screen point `at` at once, as a pinch does.
    pub fn zoom_now(&mut self, levels: f64, at: [f64; 2]) {
        self.zoom_target = None;
        self.zoom_about(self.camera.zoom + levels, at);
    }

    fn zoom_about(&mut self, zoom: f64, at: [f64; 2]) {
        let before = self.camera.unproject(at);
        self.camera.zoom = zoom;
        self.camera.constrain();
        let after = self.camera.unproject(at);
        self.camera.center[0] += before[0] - after[0];
        self.camera.center[1] += before[1] - after[1];
        self.camera.constrain();
    }

    /// Turns the map by `bearing` radians and tilts it by `pitch`.
    pub fn rotate(&mut self, bearing: f64, pitch: f64) {
        self.camera.bearing += bearing;
        self.camera.pitch += pitch;
        self.camera.constrain();
    }

    /// Moves the map on by the time since the last call and takes in tiles that have loaded.
    /// Returns whether to draw another frame straight after this one.
    pub fn update(&mut self) -> bool {
        let now = Instant::now();
        let seconds = (now - self.last).as_secs_f64().min(0.1);
        self.last = now;
        self.frame += 1;
        let mut moving = false;

        if let Some((target, at)) = self.zoom_target {
            let target = target.clamp(self.camera.min_zoom(), crate::camera::MAX_ZOOM);
            let left = target - self.camera.zoom;
            if left.abs() < 0.002 {
                self.zoom_about(target, at);
                self.zoom_target = None;
            } else {
                self.zoom_about(
                    self.camera.zoom + left * (1.0 - (-seconds * 14.0).exp()),
                    at,
                );
                moving = true;
            }
        }
        if self.glide != [0.0; 2] {
            let middle = [self.camera.size[0] / 2.0, self.camera.size[1] / 2.0];
            let to = [
                middle[0] + self.glide[0] * seconds,
                middle[1] + self.glide[1] * seconds,
            ];
            self.camera.drag(middle, to);
            let slow = (-seconds * 5.0).exp();
            self.glide = [self.glide[0] * slow, self.glide[1] * slow];
            if self.glide[0].hypot(self.glide[1]) < 8.0 {
                self.glide = [0.0; 2];
            }
            moving = true;
        }
        let round = if self.globe { 1.0 } else { 0.0 };
        if self.camera.globe != round {
            let step = seconds / 0.7;
            self.camera.globe = round.clamp(self.camera.globe - step, self.camera.globe + step);
            self.camera.constrain();
            moving = true;
        }

        for (id, generation, built, fetched) in self.loader.poll() {
            if generation != self.generation {
                continue;
            }
            if fetched {
                self.failed.remove(&id);
            } else {
                // Asked again after five seconds, then ten, and so on up to a minute.
                let times = self.failed.get(&id).map_or(0, |(_, times)| *times);
                let wait = Duration::from_secs(5 << times.min(4)).min(Duration::from_secs(60));
                self.failed.insert(id, (now + wait, times + 1));
            }
            // Keep a partial tile for its base map or the host’s own layers, so that
            // one with nothing leaves the tiles around it to stand in.
            let empty = built.indices.is_empty()
                && built.solid_indices.is_empty()
                && built.labels.is_empty();
            if fetched || !empty {
                let entry = Entry {
                    gpu: self.renderer.upload(&built),
                    labels: built
                        .labels
                        .into_iter()
                        .map(|spec| TileLabel::new(spec, &self.glyphs))
                        .collect(),
                    used: self.frame,
                    partial: !fetched,
                };
                self.tiles.insert(id, (generation, entry));
            }
        }

        let visible = self.camera.visible_tiles(self.max_zoom);
        self.failed
            .retain(|id, _| visible.iter().any(|tile| tile.wrapped() == *id));
        // Nothing else draws a still map again, so the host is woken when a failed tile is due.
        let due = self.failed.values().map(|(at, _)| *at).min();
        if let Some(due) = due
            && self.retry.is_none_or(|retry| retry <= now || due < retry)
        {
            wake_later(&self.wake, due.saturating_duration_since(now));
            self.retry = Some(due);
        }
        self.shown.clear();
        let mut wanted = Vec::new();
        for &tile in &visible {
            let id = tile.wrapped();
            let current = self.tiles.get(&id).is_some_and(|(generation, entry)| {
                *generation == self.generation && !entry.partial
            });
            let waiting = self.failed.get(&id).is_some_and(|(at, _)| now < *at);
            if !current && !waiting && !wanted.contains(&id) {
                wanted.push(id);
            }
            if self.tiles.contains_key(&id) {
                self.shown.push(Shown {
                    position: tile,
                    clip: FULL,
                });
                continue;
            }
            // Until the tile loads, show the part of a loaded ancestor it covers, or else the
            // loaded tiles one level down.
            let mut ancestor = tile;
            let mut found = false;
            while let Some(parent) = ancestor.parent() {
                ancestor = parent;
                if self.tiles.contains_key(&ancestor.wrapped()) {
                    let levels = tile.z - ancestor.z;
                    let side = TILE / (1u32 << levels) as f32;
                    let x = (tile.x - (ancestor.x << levels)) as f32 * side;
                    let y = (tile.y - (ancestor.y << levels)) as f32 * side;
                    self.shown.push(Shown {
                        position: ancestor,
                        clip: [x, y, x + side, y + side],
                    });
                    found = true;
                    break;
                }
            }
            if !found && tile.z < 22 {
                for child in tile.children() {
                    if self.tiles.contains_key(&child.wrapped()) {
                        self.shown.push(Shown {
                            position: child,
                            clip: FULL,
                        });
                    }
                }
            }
        }
        self.loader.request(wanted);

        for shown in &self.shown {
            if let Some((_, entry)) = self.tiles.get_mut(&shown.position.wrapped()) {
                entry.used = self.frame;
            }
        }
        if self.tiles.len() > 192 {
            let mut ages: Vec<u64> = self.tiles.values().map(|(_, entry)| entry.used).collect();
            ages.sort_unstable();
            let oldest = ages[ages.len() - 160];
            self.tiles.retain(|_, (_, entry)| entry.used >= oldest);
        }

        let sets: Vec<LabelSet> = self
            .shown
            .iter()
            .map(|shown| LabelSet {
                tile: shown.position,
                clip: shown.clip,
                labels: &self.tiles[&shown.position.wrapped()].1.labels,
            })
            .collect();
        let background = self.style.background();
        let [r, g, b, _] = background.0.map(u32::from);
        let ink = if r * 3 + g * 6 + b > 1280 {
            Color::hex(0x55585e)
        } else {
            Color::hex(0xa0a4ad)
        };
        let fading = self.labeler.place(
            &self.camera,
            &sets,
            Some((
                if self.style.contours() {
                    self.terrain_attribution
                        .as_ref()
                        .unwrap_or(&self.attribution)
                } else {
                    &self.attribution
                },
                10.0,
                ink,
                background.alpha(0.8),
            )),
            &mut self.glyphs,
            seconds as f32,
        );
        moving || fading || self.loader.pending()
    }

    /// Draws the map as `update` left it.
    pub fn render(&mut self, target: &wgpu::TextureView) {
        let srgb = if self.renderer.srgb() { 1.0 } else { 0.0 };
        let sphere = self.camera.sphere();
        let draws: Vec<(&GpuTile, TileUniform)> = self
            .shown
            .iter()
            .map(|shown| {
                let TileId { z, x, y } = shown.position;
                let count = f64::from(1u32 << z);
                let uniform = TileUniform {
                    matrix: self
                        .camera
                        .tile_matrix(shown.position)
                        .as_mat4()
                        .to_cols_array(),
                    round: sphere.matrix.as_mat4().to_cols_array(),
                    clip: shown.clip,
                    params: [
                        (self.camera.zoom - f64::from(z)) as f32,
                        (1.0 / self.camera.scale(z)) as f32,
                        self.camera.pixels_per_meter(z) as f32,
                        srgb,
                    ],
                    place: [
                        (f64::from(x) / count - self.camera.center[0]) as f32,
                        (f64::from(y) / count) as f32,
                        (1.0 / (f64::from(TILE) * count)) as f32,
                        sphere.flat as f32,
                    ],
                    globe: [
                        sphere.tilt[0] as f32,
                        sphere.tilt[1] as f32,
                        sphere.radius as f32,
                        0.0,
                    ],
                    eye: sphere.eye.as_vec3().extend(0.0).to_array(),
                };
                (&self.tiles[&shown.position.wrapped()].1.gpu, uniform)
            })
            .collect();
        let background = self.style.background();
        let body = (sphere.flat < 1.0).then(|| Body {
            inverse: sphere.matrix.inverse().as_mat4().to_cols_array(),
            radius: sphere.radius as f32,
            color: background,
        });
        self.renderer.render(
            target,
            mix(self.style.space(), background, sphere.flat),
            body,
            &draws,
            &self.labeler.vertices,
            &mut self.glyphs,
        );
    }
}

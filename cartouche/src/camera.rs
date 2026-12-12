use crate::geo::{TILE, TileId};
use glam::{DMat4, DVec3, DVec4};
use std::f64::consts::{PI, TAU};

const FOV: f64 = 0.6435011087932844;
/// The steepest tilt, in radians.
pub const MAX_PITCH: f64 = std::f64::consts::FRAC_PI_3;
pub const MAX_ZOOM: f64 = 21.0;
const EARTH: f64 = 40_075_016.686;
/// A globe flattens into a map between these zooms, where the two look alike.
const FLATTEN: [f64; 2] = [5.0, 7.0];

/// Where the map is seen from. Sizes are in logical pixels.
#[derive(Clone, Copy, Debug)]
pub struct Camera {
    /// The mercator point at the middle of the view.
    pub center: [f64; 2],
    /// At zoom `z` the world is `512 * 2^z` pixels wide where the camera looks.
    pub zoom: f64,
    /// Radians clockwise from north of the direction that points up the screen.
    pub bearing: f64,
    /// Radians of tilt away from looking straight down.
    pub pitch: f64,
    pub size: [f64; 2],
    /// From 0 for a flat map to 1 for a globe when zoomed out.
    pub globe: f64,
}

/// What the GPU needs to wrap a tile round the globe.
pub(crate) struct Sphere {
    /// World pixels around the middle of the view, y up and z towards the camera, to clip space.
    pub matrix: DMat4,
    pub eye: DVec3,
    pub radius: f64,
    /// Sine and cosine of the latitude in the middle of the view.
    pub tilt: [f64; 2],
    /// From 0 where tiles lie on the globe to 1 where they lie flat.
    pub flat: f64,
}

impl Camera {
    /// The world's width in pixels.
    pub fn world_size(&self) -> f64 {
        f64::from(TILE) * self.zoom.exp2()
    }

    /// The zoom at which the world is as tall as the view, the furthest out the camera goes.
    pub fn min_zoom(&self) -> f64 {
        (self.size[1] / f64::from(TILE)).log2().max(0.0)
    }

    /// Keeps the camera on the map: the world never ends inside the view.
    pub(crate) fn constrain(&mut self) {
        self.zoom = self.zoom.clamp(self.min_zoom(), MAX_ZOOM);
        self.pitch = self.pitch.clamp(0.0, MAX_PITCH);
        let mut margin = (0.5 * self.size[1] / self.world_size()).min(0.5);
        if self.sphere().flat < 0.5 {
            // A globe can be turned nearly to its poles.
            margin = margin.min(0.03);
        }
        self.center = [
            self.center[0].rem_euclid(1.0),
            self.center[1].clamp(margin, 1.0 - margin),
        ];
    }

    /// Camera space to clip space, and the camera's distance from the middle of the view.
    fn perspective(&self) -> (DMat4, f64) {
        let distance = 0.5 * self.size[1] / (FOV / 2.0).tan();
        let (near, far) = (distance / 20.0, distance * 4.0);
        let focal = 1.0 / (FOV / 2.0).tan();
        // Right-handed, with depth from zero at `near` to one at `far`.
        let perspective = DMat4::from_cols_array(&[
            focal / (self.size[0] / self.size[1]),
            0.0,
            0.0,
            0.0,
            0.0,
            focal,
            0.0,
            0.0,
            0.0,
            0.0,
            far / (near - far),
            -1.0,
            0.0,
            0.0,
            near * far / (near - far),
            0.0,
        ]);
        (perspective, distance)
    }

    /// World pixels around the middle of the view, y up and z towards the camera, to camera space.
    fn view(&self) -> DMat4 {
        DMat4::from_translation(DVec3::new(0.0, 0.0, -self.perspective().1))
            * DMat4::from_rotation_x(-self.pitch)
            * DMat4::from_rotation_z(self.bearing)
    }

    /// As `view`, to clip space.
    fn view_projection(&self) -> DMat4 {
        self.perspective().0 * self.view()
    }

    /// Mercator y to the sine and cosine of its latitude.
    fn latitude(y: f64) -> [f64; 2] {
        let v = PI * (1.0 - 2.0 * y);
        [v.tanh(), 1.0 / v.cosh()]
    }

    pub(crate) fn sphere(&self) -> Sphere {
        let tilt = Self::latitude(self.center[1]);
        let t = ((self.zoom - FLATTEN[0]) / (FLATTEN[1] - FLATTEN[0])).clamp(0.0, 1.0);
        Sphere {
            matrix: self.view_projection(),
            eye: self.view().inverse().transform_point3(DVec3::ZERO),
            // The globe is as large as it takes for the middle of the view to match the flat map.
            radius: self.world_size() / (TAU * tilt[1]),
            tilt,
            flat: 1.0 - self.globe * (1.0 - t * t * (3.0 - 2.0 * t)),
        }
    }

    /// A tile's own pixels, `0..512` across it, to clip space on the flat map.
    pub(crate) fn tile_matrix(&self, id: TileId) -> DMat4 {
        let world = self.world_size();
        let count = f64::from(1u32 << id.z);
        let origin = DVec3::new(
            (f64::from(id.x) / count - self.center[0]) * world,
            (self.center[1] - f64::from(id.y) / count) * world,
            0.0,
        );
        let scale = self.scale(id.z);
        self.view_projection()
            * DMat4::from_translation(origin)
            * DMat4::from_scale(DVec3::new(scale, -scale, scale))
    }

    /// Screen pixels per tile pixel for tiles of zoom `z`.
    pub fn scale(&self, z: u8) -> f64 {
        (self.zoom - f64::from(z)).exp2()
    }

    /// Tile pixels per metre at the centre's latitude, for tiles of zoom `z`.
    pub(crate) fn pixels_per_meter(&self, z: u8) -> f64 {
        f64::from(TILE) * f64::from(1u32 << z) / (EARTH * Self::latitude(self.center[1])[1])
    }

    /// The screen pixel a mercator point shows at, or `None` when it is behind the camera or
    /// round the back of the globe. `x` may run outside `0..1` to name a copy of the world.
    pub fn project(&self, mercator: [f64; 2]) -> Option<[f64; 2]> {
        self.projector().project(mercator)
    }

    /// Projects many points for the price of setting up once.
    pub(crate) fn projector(&self) -> Projector {
        Projector {
            camera: *self,
            sphere: self.sphere(),
            world: self.world_size(),
        }
    }
    /// The ray from the camera through a screen pixel, in world pixels around the middle of the
    /// view: where it starts and which way it goes.
    fn ray(&self, screen: [f64; 2]) -> (DVec3, DVec3) {
        let inverse = self.view_projection().inverse();
        let x = 2.0 * screen[0] / self.size[0] - 1.0;
        let y = 1.0 - 2.0 * screen[1] / self.size[1];
        let near = inverse.project_point3(DVec3::new(x, y, 0.0));
        let far = inverse.project_point3(DVec3::new(x, y, 1.0));
        (near, (far - near).normalize())
    }

    /// The mercator point of the globe under a screen pixel, or `None` where that is space.
    fn on_globe(&self, screen: [f64; 2]) -> Option<[f64; 2]> {
        let sphere = self.sphere();
        let (start, direction) = self.ray(screen);
        let from_middle = start - DVec3::new(0.0, 0.0, -sphere.radius);
        let along = from_middle.dot(direction);
        let inside = along * along - from_middle.length_squared() + sphere.radius * sphere.radius;
        if inside < 0.0 {
            return None;
        }
        let normal = (from_middle + direction * (-along - inside.sqrt())) / sphere.radius;
        let [sin, cos] = sphere.tilt;
        let y = normal.y * cos + normal.z * sin;
        let z = normal.z * cos - normal.y * sin;
        let latitude = y.clamp(-1.0, 1.0).asin().clamp(-1.4844, 1.4844);
        Some([
            self.center[0] + normal.x.atan2(z) / TAU,
            0.5 - (PI / 4.0 + latitude / 2.0).tan().ln() / TAU,
        ])
    }

    /// The mercator point of the ground under a screen pixel. Off the edge of a globe, the point
    /// the flat map would have there.
    pub fn unproject(&self, screen: [f64; 2]) -> [f64; 2] {
        let flat = self.sphere().flat;
        let globe = if flat < 1.0 {
            self.on_globe(screen)
        } else {
            None
        };
        if let Some(point) = globe
            && flat <= 0.0
        {
            return point;
        }
        let (start, direction) = self.ray(screen);
        let ground = start - direction * (start.z / direction.z);
        let world = self.world_size();
        let plane = [
            self.center[0] + ground.x / world,
            self.center[1] - ground.y / world,
        ];
        let Some(mut point) = globe else {
            return plane;
        };
        if flat >= 0.5 {
            point = plane;
        }
        // Between globe and flat map the ground is a blend of the two, which has no formula
        // going backwards: walk to the point that `project` puts under the pixel.
        let projector = self.projector();
        let step = 0.01 / world;
        for _ in 0..12 {
            let (Some(here), Some(right), Some(down)) = (
                projector.project(point),
                projector.project([point[0] + step, point[1]]),
                projector.project([point[0], point[1] + step]),
            ) else {
                break;
            };
            let off = [screen[0] - here[0], screen[1] - here[1]];
            if off[0].hypot(off[1]) < 0.01 {
                break;
            }
            let (a, b) = ((right[0] - here[0]) / step, (down[0] - here[0]) / step);
            let (c, d) = ((right[1] - here[1]) / step, (down[1] - here[1]) / step);
            let determinant = a * d - b * c;
            if determinant.abs() < f64::EPSILON {
                break;
            }
            point = [
                point[0] + (d * off[0] - b * off[1]) / determinant,
                point[1] + (a * off[1] - c * off[0]) / determinant,
            ];
        }
        point
    }

    /// Moves the centre so that the ground now under `to` is the ground that was under `from`.
    pub(crate) fn drag(&mut self, from: [f64; 2], to: [f64; 2]) {
        let (a, b) = (self.unproject(from), self.unproject(to));
        self.center = [self.center[0] + a[0] - b[0], self.center[1] + a[1] - b[1]];
        self.constrain();
    }

    /// The tiles of the zoom nearest the camera's, no deeper than `max_zoom`, that the view
    /// touches, nearest the centre first.
    pub fn visible_tiles(&self, max_zoom: u8) -> Vec<TileId> {
        let z = (self.zoom.floor() as i32).clamp(0, i32::from(max_zoom)) as u8;
        let count = f64::from(1u32 << z);
        let [w, h] = self.size;
        let round = self.sphere().flat < 0.5;
        // On a globe the view's corners may be space, so look at points all over it, and take a
        // tile more each way for what lies between them.
        let (steps, spare) = if round { (12, 1) } else { (1, 0) };
        let mut points = Vec::new();
        for i in 0..=steps {
            for j in 0..=steps {
                let screen = [
                    w * f64::from(i) / f64::from(steps),
                    h * f64::from(j) / f64::from(steps),
                ];
                points.extend(if round {
                    self.on_globe(screen)
                } else {
                    Some(self.unproject(screen))
                });
            }
        }
        points.push(self.center);
        let range = |axis: usize| {
            let low = points.iter().map(|c| c[axis]).fold(f64::MAX, f64::min);
            let high = points.iter().map(|c| c[axis]).fold(f64::MIN, f64::max);
            (
                (low * count).floor() as i32 - spare,
                (high * count).floor() as i32 + spare,
            )
        };
        let ((x0, x1), (y0, y1)) = (range(0), range(1));
        let (y0, y1) = (y0.max(0), y1.min(count as i32 - 1));
        // A globe shows each tile once, however far round it the view reaches: all the way
        // round, the copy of each nearest the middle of the view.
        let (x0, x1) = if round && x1 - x0 + 1 >= count as i32 {
            let x0 = (self.center[0] * count - count / 2.0 + 0.5).floor() as i32;
            (x0, x0 + count as i32 - 1)
        } else {
            (x0, x1)
        };
        let mut tiles = Vec::new();
        for y in y0..=y1 {
            for x in x0..=x1 {
                tiles.push(TileId { z, x, y });
            }
        }
        let distance = |t: &TileId| {
            let dx = (f64::from(t.x) + 0.5) / count - self.center[0];
            let dy = (f64::from(t.y) + 0.5) / count - self.center[1];
            dx * dx + dy * dy
        };
        tiles.sort_by(|a, b| distance(a).total_cmp(&distance(b)));
        tiles.truncate(96);
        tiles
    }
}

pub(crate) struct Projector {
    camera: Camera,
    sphere: Sphere,
    world: f64,
}

impl Projector {
    pub fn project(&self, mercator: [f64; 2]) -> Option<[f64; 2]> {
        let sphere = &self.sphere;
        let flat = DVec3::new(
            (mercator[0] - self.camera.center[0]) * self.world,
            (self.camera.center[1] - mercator[1]) * self.world,
            0.0,
        );
        let mut clip = sphere.matrix * flat.extend(1.0);
        if sphere.flat < 1.0 {
            let [sin, cos] = Camera::latitude(mercator[1]);
            let longitude = (mercator[0] - self.camera.center[0]) * TAU;
            let normal = DVec3::new(cos * longitude.sin(), sin, cos * longitude.cos());
            let normal = DVec3::new(
                normal.x,
                normal.y * sphere.tilt[1] - normal.z * sphere.tilt[0],
                normal.y * sphere.tilt[0] + normal.z * sphere.tilt[1],
            );
            let position = normal * sphere.radius - DVec3::new(0.0, 0.0, sphere.radius);
            // Out of sight round the back, or seen so edge-on that it could not be read.
            if normal.dot((sphere.eye - position).normalize()) < 0.12 * (1.0 - sphere.flat) {
                return None;
            }
            let round: DVec4 = sphere.matrix * position.extend(1.0);
            clip = round.lerp(clip, sphere.flat);
        }
        (clip.w > 0.0).then(|| {
            [
                (clip.x / clip.w + 1.0) / 2.0 * self.camera.size[0],
                (1.0 - clip.y / clip.w) / 2.0 * self.camera.size[1],
            ]
        })
    }
}

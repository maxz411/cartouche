//! Where tiles come from, and the work of fetching them and drawing them with a style.

use crate::geo::TileId;
use crate::layer::Own;
use crate::pen::{Built, Pen};
use crate::style::{Feature, Style, Tags};
use crate::{mvt, terrain};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

/// A server of vector tiles.
#[derive(Clone, Debug)]
pub struct Source {
    /// Either a tile address with `{z}`, `{x}` and `{y}` in it, or the address of a TileJSON
    /// document that names one.
    pub url: String,
    /// The deepest zoom the source has tiles for.
    pub max_zoom: u8,
    /// The credit shown in the corner of the map.
    pub attribution: String,
}

impl Source {
    /// OpenStreetMap as served by OpenFreeMap, in the OpenMapTiles schema.
    pub fn openfreemap() -> Source {
        Source {
            url: "https://tiles.openfreemap.org/planet".to_owned(),
            max_zoom: 14,
            attribution: "OpenFreeMap © OpenMapTiles Data from OpenStreetMap".to_owned(),
        }
    }
}

/// Called from any thread when a tile is ready, so the host can ask for a frame.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// A tile that finished loading: which, the style generation it was drawn with, the result, and
/// whether all requested data arrived. Incomplete tiles are retried.
pub(crate) type Loaded = (TileId, u64, Built, bool);

/// Calls `wake` once `delay` has passed.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn wake_later(wake: &Wake, delay: std::time::Duration) {
    let wake = wake.clone();
    std::thread::spawn(move || {
        std::thread::sleep(delay);
        wake();
    });
}

/// Calls `wake` once `delay` has passed.
#[cfg(target_arch = "wasm32")]
pub(crate) fn wake_later(wake: &Wake, delay: std::time::Duration) {
    use wasm_bindgen::JsCast;
    let wake = wake.clone();
    let callback = wasm_bindgen::closure::Closure::once_into_js(move || wake());
    if let Some(window) = web_sys::window() {
        let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(
            callback.unchecked_ref(),
            delay.as_millis() as i32,
        );
    }
}

/// Everything that decides how a tile is drawn.
pub(crate) struct Scene {
    pub style: Arc<dyn Style>,
    /// The host's own layers, by name.
    pub layers: Vec<(String, Arc<Vec<Own>>)>,
}

fn wants_terrain(id: TileId, style: &dyn Style) -> bool {
    (8..=14).contains(&id.z) && style.contours()
}

fn build(id: TileId, bytes: &[u8], scene: &Scene, heights: &[Arc<Vec<f32>>]) -> Built {
    let tile = mvt::decode(bytes);
    let mut pen = Pen::new(id);
    for layer in &tile.layers {
        for raw in &layer.features {
            let feature = Feature {
                layer: &layer.name,
                kind: raw.kind,
                geometry: &raw.geometry,
                tile: id,
                tags: Tags::Source(layer, raw),
            };
            scene.style.draw(&feature, &mut pen);
        }
    }
    if heights.len() == 9 && scene.style.contours() {
        terrain::draw(&mut pen, heights);
    }
    for (name, shapes) in &scene.layers {
        for shape in shapes.iter() {
            if let Some(geometry) = shape.within(id) {
                let feature = Feature {
                    layer: name,
                    kind: shape.kind,
                    geometry: &geometry,
                    tile: id,
                    tags: Tags::Own(&shape.tags),
                };
                scene.style.draw(&feature, &mut pen);
            }
        }
    }
    pen.finish()
}

/// The tile address template a TileJSON document names.
fn template(tilejson: &[u8]) -> Option<String> {
    let json: serde_json::Value = serde_json::from_slice(tilejson).ok()?;
    Some(json.get("tiles")?.get(0)?.as_str()?.to_owned())
}

fn address(template: &str, id: TileId) -> String {
    template
        .replace("{z}", &id.z.to_string())
        .replace("{x}", &id.x.to_string())
        .replace("{y}", &id.y.to_string())
}

/// Tiles as they came from the source, kept so a change of style needs no network.
#[derive(Default)]
struct Fetched<T = u8> {
    tiles: HashMap<TileId, Arc<Vec<T>>>,
    order: VecDeque<TileId>,
}

impl<T> Fetched<T> {
    fn insert(&mut self, id: TileId, bytes: Arc<Vec<T>>) {
        if self.tiles.insert(id, bytes).is_none() {
            self.order.push_back(id);
        }
        if self.order.len() > 512
            && let Some(oldest) = self.order.pop_front()
        {
            self.tiles.remove(&oldest);
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use native::Loader;
#[cfg(target_arch = "wasm32")]
pub(crate) use web::Loader;

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use super::*;
    use std::collections::HashSet;
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::sync::{Condvar, Mutex};

    struct State {
        /// The tiles still to load, most wanted first.
        wanted: Vec<TileId>,
        busy: HashSet<TileId>,
        scene: Arc<Scene>,
        generation: u64,
        template: Option<String>,
        fetched: Fetched,
        terrain: Fetched<f32>,
        loading: HashSet<TileId>,
        closed: bool,
    }

    struct Shared {
        state: Mutex<State>,
        changed: Condvar,
        source: Source,
        agent: ureq::Agent,
        wake: Wake,
    }

    /// Loads tiles on a few threads.
    pub(crate) struct Loader {
        shared: Arc<Shared>,
        loaded: Receiver<Loaded>,
    }

    fn get(agent: &ureq::Agent, url: &str) -> Option<Vec<u8>> {
        agent.get(url).call().ok()?.body_mut().read_to_vec().ok()
    }

    fn work(shared: &Shared, loaded: &Sender<Loaded>) {
        loop {
            let mut state = shared.state.lock().unwrap();
            let id = loop {
                if state.closed {
                    return;
                }
                let next = state.wanted.iter().position(|id| !state.busy.contains(id));
                match next {
                    Some(next) => break state.wanted.remove(next),
                    None => state = shared.changed.wait(state).unwrap(),
                }
            };
            state.busy.insert(id);
            let (scene, generation) = (state.scene.clone(), state.generation);
            let (mut bytes, mut template) = (
                state.fetched.tiles.get(&id).cloned(),
                state.template.clone(),
            );
            drop(state);

            if bytes.is_none() {
                if template.is_none() {
                    template = if shared.source.url.contains("{z}") {
                        Some(shared.source.url.clone())
                    } else {
                        get(&shared.agent, &shared.source.url)
                            .and_then(|json| super::template(&json))
                    };
                }
                bytes = template
                    .as_ref()
                    .and_then(|template| get(&shared.agent, &address(template, id)))
                    .map(Arc::new);
            }
            let mut heights = Vec::new();
            let terrain = wants_terrain(id, scene.style.as_ref());
            if terrain && bytes.is_some() {
                for sample in terrain::samples(id) {
                    let mut state = shared.state.lock().unwrap();
                    while state.loading.contains(&sample) {
                        state = shared.changed.wait(state).unwrap();
                    }
                    if state.closed || state.generation != generation {
                        break;
                    }
                    if let Some(data) = state.terrain.tiles.get(&sample) {
                        heights.push(data.clone());
                        continue;
                    }
                    state.loading.insert(sample);
                    drop(state);
                    let data = get(&shared.agent, &address(terrain::URL, sample))
                        .and_then(|bytes| terrain::decode(&bytes))
                        .map(Arc::new);
                    let mut state = shared.state.lock().unwrap();
                    state.loading.remove(&sample);
                    shared.changed.notify_all();
                    let Some(data) = data else { break };
                    state.terrain.insert(sample, data.clone());
                    heights.push(data);
                }
            }
            let built = build(
                id,
                bytes.as_deref().map_or(&[], Vec::as_slice),
                &scene,
                &heights,
            );
            let fetched = bytes.is_some() && (!terrain || heights.len() == 9);

            let mut state = shared.state.lock().unwrap();
            state.busy.remove(&id);
            state.template = state.template.take().or(template);
            if let Some(bytes) = bytes {
                state.fetched.insert(id, bytes);
            }
            drop(state);
            if loaded.send((id, generation, built, fetched)).is_err() {
                return;
            }
            (shared.wake)();
        }
    }

    impl Loader {
        pub fn new(source: Source, scene: Arc<Scene>, wake: Wake) -> Loader {
            let shared = Arc::new(Shared {
                state: Mutex::new(State {
                    wanted: Vec::new(),
                    busy: HashSet::new(),
                    scene,
                    generation: 0,
                    template: None,
                    fetched: Fetched::default(),
                    terrain: Fetched::default(),
                    loading: HashSet::new(),
                    closed: false,
                }),
                changed: Condvar::new(),
                source,
                agent: ureq::Agent::new_with_defaults(),
                wake,
            });
            let (sender, loaded) = channel();
            for _ in 0..6 {
                let (shared, sender) = (shared.clone(), sender.clone());
                std::thread::spawn(move || work(&shared, &sender));
            }
            Loader { shared, loaded }
        }

        /// Replaces the tiles to load, most wanted first.
        pub fn request(&mut self, wanted: Vec<TileId>) {
            self.shared.state.lock().unwrap().wanted = wanted;
            self.shared.changed.notify_all();
        }

        /// Tiles drawn from now on use `scene` and carry `generation`.
        pub fn set_scene(&mut self, scene: Arc<Scene>, generation: u64) {
            let mut state = self.shared.state.lock().unwrap();
            state.scene = scene;
            state.generation = generation;
        }

        pub fn poll(&mut self) -> Vec<Loaded> {
            self.loaded.try_iter().collect()
        }

        /// Whether `poll` has more to give without anything new arriving.
        pub fn pending(&self) -> bool {
            false
        }
    }

    impl Drop for Loader {
        fn drop(&mut self) {
            self.shared.state.lock().unwrap().closed = true;
            self.shared.changed.notify_all();
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod web {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashSet;
    use std::rc::Rc;
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::{JsFuture, spawn_local};

    struct State {
        wanted: Vec<TileId>,
        busy: HashSet<TileId>,
        /// Tiles fetched and waiting to be drawn, `None` for those that failed.
        arrived: VecDeque<(TileId, Option<Arc<Vec<u8>>>)>,
        template: Option<String>,
        fetched: Fetched,
        terrain: Fetched<f32>,
        loading: HashMap<TileId, js_sys::Promise>,
        source: Source,
        contours: bool,
        wake: Wake,
    }

    /// Fetches tiles with the browser and draws them one a frame, as there is one thread.
    pub(crate) struct Loader {
        state: Rc<RefCell<State>>,
        scene: Arc<Scene>,
        generation: u64,
    }

    async fn get(url: &str) -> Option<Vec<u8>> {
        let window = web_sys::window()?;
        let response: web_sys::Response = JsFuture::from(window.fetch_with_str(url))
            .await
            .ok()?
            .dyn_into()
            .ok()?;
        if !response.ok() {
            return None;
        }
        let buffer = JsFuture::from(response.array_buffer().ok()?).await.ok()?;
        Some(js_sys::Uint8Array::new(&buffer).to_vec())
    }

    async fn fetch(state: Rc<RefCell<State>>, id: TileId) {
        let (mut template, url) = {
            let state = state.borrow();
            (state.template.clone(), state.source.url.clone())
        };
        if template.is_none() {
            template = if url.contains("{z}") {
                Some(url)
            } else {
                get(&url).await.and_then(|json| super::template(&json))
            };
        }
        let cached = state.borrow().fetched.tiles.get(&id).cloned();
        let bytes = match &template {
            _ if cached.is_some() => cached,
            Some(template) => get(&address(template, id)).await.map(Arc::new),
            None => None,
        };
        if bytes.is_some() && state.borrow().contours && (8..=14).contains(&id.z) {
            for sample in terrain::samples(id) {
                if !state.borrow().contours {
                    break;
                }
                if state.borrow().terrain.tiles.contains_key(&sample) {
                    continue;
                }
                let pending = state
                    .borrow_mut()
                    .loading
                    .entry(sample)
                    .or_insert_with(|| {
                        let state = state.clone();
                        wasm_bindgen_futures::future_to_promise(async move {
                            let data = get(&address(terrain::URL, sample))
                                .await
                                .and_then(|bytes| terrain::decode(&bytes));
                            let mut state = state.borrow_mut();
                            state.loading.remove(&sample);
                            if let Some(data) = data {
                                state.terrain.insert(sample, Arc::new(data));
                            }
                            Ok(wasm_bindgen::JsValue::UNDEFINED)
                        })
                    })
                    .clone();
                let _ = JsFuture::from(pending).await;
                if !state.borrow().terrain.tiles.contains_key(&sample) {
                    break;
                }
            }
        }
        {
            let mut state = state.borrow_mut();
            state.busy.remove(&id);
            state.template = state.template.take().or(template);
            if let Some(bytes) = &bytes {
                state.fetched.insert(id, bytes.clone());
            }
            state.arrived.push_back((id, bytes));
            (state.wake)();
        }
        pump(&state);
    }

    /// Starts fetching wanted tiles, a few at a time.
    fn pump(state: &Rc<RefCell<State>>) {
        loop {
            let mut inner = state.borrow_mut();
            // Until the tile address is known, one fetch finds it out.
            let limit = if inner.template.is_some() { 6 } else { 1 };
            if inner.busy.len() >= limit || inner.wanted.is_empty() {
                return;
            }
            let id = inner.wanted.remove(0);
            let missing = inner.contours
                && (8..=14).contains(&id.z)
                && terrain::samples(id)
                    .iter()
                    .any(|sample| !inner.terrain.tiles.contains_key(sample));
            if !missing && let Some(bytes) = inner.fetched.tiles.get(&id).cloned() {
                inner.arrived.push_back((id, Some(bytes)));
                (inner.wake)();
            } else if inner.busy.insert(id) {
                spawn_local(fetch(state.clone(), id));
            }
        }
    }

    impl Loader {
        pub fn new(source: Source, scene: Arc<Scene>, wake: Wake) -> Loader {
            Loader {
                state: Rc::new(RefCell::new(State {
                    wanted: Vec::new(),
                    busy: HashSet::new(),
                    arrived: VecDeque::new(),
                    template: None,
                    fetched: Fetched::default(),
                    terrain: Fetched::default(),
                    loading: HashMap::new(),
                    source,
                    contours: scene.style.contours(),
                    wake,
                })),
                scene,
                generation: 0,
            }
        }

        pub fn request(&mut self, wanted: Vec<TileId>) {
            {
                let mut state = self.state.borrow_mut();
                let waiting: HashSet<TileId> = state.arrived.iter().map(|(id, _)| *id).collect();
                state.wanted = wanted
                    .into_iter()
                    .filter(|id| !waiting.contains(id) && !state.busy.contains(id))
                    .collect();
            }
            pump(&self.state);
        }

        pub fn set_scene(&mut self, scene: Arc<Scene>, generation: u64) {
            let mut state = self.state.borrow_mut();
            if state.contours != scene.style.contours() {
                state.contours = scene.style.contours();
                // Requeue cached vector tiles with the new terrain requirements.
                state.arrived.clear();
                state.wanted.clear();
            }
            self.scene = scene;
            self.generation = generation;
        }

        pub fn poll(&mut self) -> Vec<Loaded> {
            let arrived = self.state.borrow_mut().arrived.pop_front();
            arrived
                .map(|(id, bytes)| {
                    let terrain = wants_terrain(id, self.scene.style.as_ref());
                    let heights: Vec<_> = if terrain {
                        let state = self.state.borrow();
                        terrain::samples(id)
                            .iter()
                            .filter_map(|sample| state.terrain.tiles.get(sample).cloned())
                            .collect()
                    } else {
                        Vec::new()
                    };
                    let built = build(
                        id,
                        bytes.as_deref().map_or(&[], Vec::as_slice),
                        &self.scene,
                        &heights,
                    );
                    (
                        id,
                        self.generation,
                        built,
                        bytes.is_some() && (!terrain || heights.len() == 9),
                    )
                })
                .into_iter()
                .collect()
        }

        pub fn pending(&self) -> bool {
            !self.state.borrow().arrived.is_empty()
        }
    }
}

# cartouche

A small map renderer for OpenStreetMap, drawn with [wgpu](https://wgpu.rs) and styled in code. It runs in a desktop window, in a browser, and inside Electron.

![A tilted city with buildings standing up](docs/city.png)

The core does little: it fetches vector tiles, hands every feature in them to your style, and draws what the style drew. The style is ordinary code, so it can do anything to the map, including changing the shapes on the way.

![The same city drawn in pencil](docs/pencil.png)

![The world as a globe](docs/globe.png)

## Run it

Desktop:

```sh
cargo run --release -p cartouche-viewer
```

Drag to move, scroll to zoom, drag with the right button to turn and tilt. Press 1 through 4 for day, night, pencil and topo, and G for a globe.

Browser, with [wasm-bindgen](https://github.com/wasm-bindgen/wasm-bindgen) 0.2.130 and the `wasm32-unknown-unknown` target installed:

```sh
node web/build.mjs
python -m http.server --directory web
```

The page needs WebGPU.

## Styles

Press 4 in either viewer, use `styles::Topo::default()` in Rust or set `style: "topo"` in JavaScript for a topographic map. The browser demo has its blueprint example on 5.

![Contour lines and trails around Chamonix](docs/topo.png)

Topo fetches [Mapzen elevation tiles](docs/terrain.md) from AWS at tile zooms 8 through 14, including when you supply your own vector source. The contour interval decreases from 500 m to 10 m as you zoom in. Every fifth line is heavier. If elevation data is unavailable, the map still draws roads, trails and summit heights while it retries.

A style is a function from a feature to drawing. This one draws water and roads, and makes the roads waver like a line drawn by hand:

```rust
use cartouche::{Color, Feature, Pen, Sketch, Stroke, Style};

struct Chalk;

impl Style for Chalk {
    fn background(&self) -> Color {
        Color::hex(0x17345c)
    }

    fn draw(&self, feature: &Feature, pen: &mut Pen) {
        match feature.layer {
            "water" => pen.fill(0, feature.geometry, Color::hex(0x122a4b)),
            "transportation" => {
                let sketch = Sketch::new(feature.tile, 1);
                let lines: Vec<_> = feature.geometry.iter().map(|line| sketch.wobble(line, 1.6, 26.0)).collect();
                let stroke = Stroke::new(Color::hex(0xe8f1ff), feature.zoom(), |zoom| 1.5f32.powf(zoom - 13.0));
                pen.stroke(1, &lines, stroke);
            }
            _ => {}
        }
    }
}
```

The pen fills areas, strokes lines, raises blocks, places dots and writes labels. Flat shapes take an order: lower orders go underneath, and the built-in styles draw the map in orders below 1000. Geometry is in tile pixels, one screen pixel each when the camera's zoom equals the tile's, so a wobble of 1.6 is 1.6 pixels.

Features come from the [OpenMapTiles schema](https://openmaptiles.org/schema/) as served by [OpenFreeMap](https://openfreemap.org); point `Source` elsewhere for other tiles. The built-in styles in [`cartouche/src/styles`](cartouche/src/styles) are written against the same API and are meant to be copied.

## Your own data

`Map::set_layer` puts points, lines and areas of your own on the map. The style draws them like everything else: it is handed each one with your layer's name. The built-in styles draw points as named dots; wrap one in `styles::Extend` to draw them your way and leave the rest of the map alone:

```rust
map.set_layer("pins", vec![Shape::point(-73.5772, 45.5048, "McGill")]);

let style = Extend {
    base: Classic::day(),
    own: |feature: &Feature, pen: &mut Pen| {
        let at = feature.geometry[0][0];
        pen.dot(1000, at, Color::hex(0xe4572e), 16.0);
        pen.dot(1001, at, Color::hex(0xffffff), 6.0);
    },
};
```

`Map::project` and `Map::unproject` go between places and screen points, for pinning anything else to the map.

## In a page or an Electron app

`web/cartouche.js` is an ES module around the WebAssembly build. In Electron it loads in a renderer like any other module.

```js
import { createMap } from "./cartouche.js";

const map = await createMap(document.querySelector("#map"), {
  style: "day",
  center: [-73.5674, 45.5019],
  zoom: 13,
  globe: true,
});

// Your own data, and your own look for it over a built-in style.
map.setLayer("pins", [
  { type: "Feature", properties: { name: "McGill" }, geometry: { type: "Point", coordinates: [-73.5772, 45.5048] } },
]);
map.setStyle({
  extends: "day",
  draw(feature, pen) {
    pen.dot(1000, "#e4572e", 16);
    pen.dot(1001, "#ffffff", 6);
    pen.label(feature.get("name") ?? "", { size: 13, color: "#b23a1a", halo: "#ffffff", offsetY: 20 });
  },
});

// Any element of the page, pinned to a place: it moves with the map and stays clickable.
map.pin(document.querySelector("#card"), [-73.5878, 45.5048]);

map.on("click", ({ at }) => console.log("clicked", at));
```

A style object with `background` and `draw` and no `extends` draws the whole map; [`web/index.html`](web/index.html) has one.

## Embedding in a wgpu app

`cartouche::Map` takes a device, a queue and a target format, and renders into any texture view you give it. [`cartouche/examples/snapshot.rs`](cartouche/examples/snapshot.rs) draws a map to a PNG with no window.

## License

MIT or Apache-2.0, at your option. The bundled font is [Inter](https://rsms.me/inter/), under the SIL Open Font License. Map data © OpenStreetMap contributors.

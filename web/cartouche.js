// The map in a page, for browsers and Electron: loads the WebAssembly, fills a container with a
// canvas, turns pointer, wheel and touch input into movement, and keeps the page's own elements
// pinned to places on the map.
import init, { Cartouche } from "./pkg/cartouche_web.js";

/**
 * Shows a map in `container`, an element sized by CSS.
 *
 * `options.style` is "day", "night", "pencil", "topo", `{ background, draw(feature, pen) }` to draw
 * everything yourself, or `{ extends: "day", draw(feature, pen) }` to draw only your own layers;
 * `options.center` is `[longitude, latitude]`; `options.zoom` a number; `options.globe` shows the
 * world as a globe when zoomed out; `options.source` is `{ url, maxZoom, attribution }` for tiles
 * other than OpenFreeMap's; `options.font` is a `Uint8Array` of a TrueType or OpenType file;
 * `options.wasm` is where the WebAssembly is, as a URL, a `Response` or its bytes, when it is not
 * beside this file.
 */
export async function createMap(container, options = {}) {
  await init(options.wasm === undefined ? undefined : { module_or_path: options.wasm });

  const canvas = document.createElement("canvas");
  canvas.style.cssText = "position:absolute;inset:0;width:100%;height:100%;display:block;touch-action:none";
  // The page's own elements sit over the map here, and take the pointer only where they are.
  const overlay = document.createElement("div");
  overlay.style.cssText = "position:absolute;inset:0;overflow:hidden;pointer-events:none";

  // Read before the wait below, in which the page may take the container out for a while.
  const unplaced = getComputedStyle(container).position === "static";

  let map;
  let queued = false;
  let closed = false;
  let seen = "";
  const pins = new Set();
  const listeners = { click: new Set(), move: new Set() };
  const emit = (type, event) => listeners[type].forEach((listener) => listener(event));
  const camera = () => {
    const [longitude, latitude, zoom, bearing, pitch] = map.camera();
    return { center: [longitude, latitude], zoom, bearing, pitch };
  };
  const place = (pin) => {
    const point = map.project(pin.at[0], pin.at[1]);
    pin.element.style.display = point ? "" : "none";
    if (point) {
      const [x, y] = pin.anchor.map((part) => -part * 100);
      pin.element.style.transform = `translate(${point[0]}px, ${point[1]}px) translate(${x}%, ${y}%)`;
    }
  };
  const draw = () => {
    queued = false;
    if (closed) return;
    const again = map.frame();
    pins.forEach(place);
    const now = map.camera().join();
    if (now !== seen) {
      seen = now;
      emit("move", camera());
    }
    if (again) schedule();
  };
  const schedule = () => {
    if (!queued && map) {
      queued = true;
      requestAnimationFrame(draw);
    }
  };
  map = await Cartouche.create(canvas, options, schedule);
  // Only now, so that a map that can't be made leaves the container as it was.
  if (unplaced) container.style.position = "relative";
  container.append(canvas, overlay);

  const resize = () => {
    const density = window.devicePixelRatio || 1;
    const width = Math.max(1, Math.round(canvas.clientWidth * density));
    const height = Math.max(1, Math.round(canvas.clientHeight * density));
    canvas.width = width;
    canvas.height = height;
    map.resize(width, height, density);
    schedule();
  };
  const observer = new ResizeObserver(resize);
  observer.observe(canvas);
  resize();

  const at = (event) => {
    const box = canvas.getBoundingClientRect();
    return [event.clientX - box.left, event.clientY - box.top];
  };
  // The pointers that are down, by id, each with where it was last seen.
  const pointers = new Map();
  let turning = false;
  // Where a press began, while it may still turn out to be a click.
  let pressed = null;
  const middle = () => {
    const points = [...pointers.values()];
    return [0, 1].map((axis) => points.reduce((sum, p) => sum + p[axis], 0) / points.length);
  };
  const spread = () => {
    const [a, b] = [...pointers.values()];
    return Math.hypot(a[0] - b[0], a[1] - b[1]);
  };

  const handlers = {
    pointerdown(event) {
      canvas.setPointerCapture(event.pointerId);
      pointers.set(event.pointerId, at(event));
      turning = event.button === 2 || event.ctrlKey;
      pressed = pointers.size === 1 && !turning ? at(event) : null;
    },
    pointermove(event) {
      if (!pointers.has(event.pointerId)) return;
      const [beforeMiddle, beforeSpread] = [middle(), pointers.size === 2 ? spread() : 0];
      const before = pointers.get(event.pointerId);
      const now = at(event);
      pointers.set(event.pointerId, now);
      if (pressed && Math.hypot(now[0] - pressed[0], now[1] - pressed[1]) > 4) pressed = null;
      if (turning) {
        map.rotate((now[0] - before[0]) * 0.005, (before[1] - now[1]) * 0.005);
      } else {
        const afterMiddle = middle();
        map.pan(...beforeMiddle, ...afterMiddle);
        if (pointers.size === 2 && beforeSpread > 0) {
          map.zoomNow(Math.log2(spread() / beforeSpread), ...afterMiddle);
        }
      }
      schedule();
    },
    pointerup(event) {
      if (!pointers.delete(event.pointerId)) return;
      if (pointers.size === 0 && !turning) map.release();
      if (pressed && event.type === "pointerup") emit("click", { at: [...map.unproject(...pressed)], point: pressed });
      pressed = null;
      schedule();
    },
    dblclick(event) {
      map.zoom(1, ...at(event));
      schedule();
    },
    contextmenu(event) {
      event.preventDefault();
    },
  };
  handlers.pointercancel = handlers.pointerup;
  for (const [name, handler] of Object.entries(handlers)) canvas.addEventListener(name, handler);
  // The wheel zooms over the page's own elements too.
  const wheel = (event) => {
    event.preventDefault();
    const lines = event.deltaMode === WheelEvent.DOM_DELTA_LINE;
    // A pinch on a trackpad arrives as a wheel with control held, and follows the fingers.
    if (event.ctrlKey) map.zoomNow(-event.deltaY / 100, ...at(event));
    else map.zoom(-event.deltaY / (lines ? 6 : 250), ...at(event));
    schedule();
  };
  container.addEventListener("wheel", wheel, { passive: false });

  return {
    /** Draws the map again with another style. */
    setStyle(style) {
      map.setStyle(style);
      schedule();
    },
    /** Shows the world as a globe when zoomed out, or as a flat map. */
    setGlobe(globe) {
      map.setGlobe(globe);
      schedule();
    },
    /**
     * Puts data of your own on the map as the layer `name`, replacing any it had: GeoJSON, or an
     * array of GeoJSON features. The style draws it: `draw` is handed each feature with
     * `feature.layer === name` and its properties as tags. The built-in styles draw points as
     * named dots, lines as lines and areas as tints.
     */
    setLayer(name, geojson) {
      const data = Array.isArray(geojson) ? { type: "FeatureCollection", features: geojson } : geojson;
      map.setLayer(name, JSON.stringify(data));
      schedule();
    },
    /**
     * Pins an element of yours to `[longitude, latitude]`: it moves with the map and hides when
     * its place is out of sight. `anchor` is the part of the element that sits on the place, as
     * fractions of its width and height: `[0.5, 1]`, the default, is the middle of its bottom
     * edge. Returns `{ moveTo([longitude, latitude]), remove() }`.
     */
    pin(element, at, { anchor = [0.5, 1] } = {}) {
      const pin = { element, at, anchor };
      element.style.position = "absolute";
      element.style.left = element.style.top = "0";
      element.style.pointerEvents = "auto";
      overlay.append(element);
      pins.add(pin);
      place(pin);
      return {
        moveTo(next) {
          pin.at = next;
          place(pin);
        },
        remove() {
          pins.delete(pin);
          element.remove();
        },
      };
    },
    /**
     * Listens for "click", told `{ at: [longitude, latitude], point: [x, y] }`, or "move", told
     * the camera each time it changes. Returns a function that stops listening.
     */
    on(type, listener) {
      listeners[type].add(listener);
      return () => listeners[type].delete(listener);
    },
    /** `{ center: [longitude, latitude], zoom, bearing, pitch }`, the angles in degrees. */
    camera,
    /** Moves the camera at once; what is left out stays as it is. */
    setCamera(next) {
      const all = { ...camera(), ...next };
      map.setCamera(all.center[0], all.center[1], all.zoom, all.bearing, all.pitch);
      schedule();
    },
    /** The point in the container a `[longitude, latitude]` shows at, or `undefined`. */
    project(at) {
      const point = map.project(at[0], at[1]);
      return point && [...point];
    },
    /** The `[longitude, latitude]` under a point in the container. */
    unproject: (point) => [...map.unproject(point[0], point[1])],
    /** Takes the map out of the container and frees it. */
    destroy() {
      closed = true;
      observer.disconnect();
      container.removeEventListener("wheel", wheel);
      canvas.remove();
      overlay.remove();
      map.free();
    },
  };
}
